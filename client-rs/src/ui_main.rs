use std::time::Instant;

use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2,
};

use crate::app::App;
use crate::session::MAX_CHANNELS;
use crate::theme;

/// 服务端内置的房间头图键（与 /api/header/*.jpg 对应）。
pub const ROOM_HEADERS: &[(&str, &str)] = &[
    ("aurora", "极光"),
    ("dusk", "暮光"),
    ("ember", "余烬"),
    ("ocean", "海洋"),
    ("forest", "森林"),
    ("mono", "石墨"),
];

impl App {
    pub fn draw_main(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let area = ui.available_rect_before_wrap();
        if area.width() < 560.0 {
            return;
        }
        let rail_width = 90.0;
        let side_width = 258.0;
        let rail_rect = Rect::from_min_size(area.min, Vec2::new(rail_width, area.height()));
        let side_rect = Rect::from_min_max(
            Pos2::new(area.left() + rail_width, area.top()),
            Pos2::new(area.left() + rail_width + side_width, area.bottom()),
        );
        let main_rect = Rect::from_min_max(Pos2::new(side_rect.right(), area.top()), area.max);

        ui.scope_builder(egui::UiBuilder::new().max_rect(rail_rect), |ui| {
            self.draw_guild_rail(ui, ctx);
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(side_rect), |ui| {
            self.draw_sidebar(ui, ctx);
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(main_rect), |ui| {
            self.draw_stage(ui, ctx);
        });
        ui.allocate_rect(area, Sense::hover());
        self.draw_menus(ctx);
    }

    // ---------------- 左侧房间栏 ----------------

    fn draw_guild_rail(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(
            rect,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(11, 12, 16, 205),
        );

        // 房间列表从顶部开始（头像与功能按钮已移到标题栏）

        // 房间列表
        let guilds = self.session.my_guilds.clone();
        let current = self.session.current_guild_id.clone();
        let list_top = rect.top() + 28.0;
        let list_limit = rect.bottom() - 60.0;
        let mut textures = Vec::with_capacity(guilds.len());
        for guild in &guilds {
            textures.push(self.header_texture(ctx, &guild.id, &guild.header, guild.header_version));
        }

        let mut tiles: Vec<(String, Rect)> = Vec::new();
        let mut clicked: Option<String> = None;
        let mut right_clicked: Option<(String, Pos2)> = None;
        let drag_active = self.dragging_guild.is_some();
        for (index, guild) in guilds.iter().enumerate() {
            let top = list_top + index as f32 * 68.0;
            if top + 58.0 > list_limit {
                break;
            }
            let tile = Rect::from_min_size(
                Pos2::new(rect.center().x - 29.0, top),
                Vec2::splat(58.0),
            );
            let response = ui.interact(
                tile,
                Id::new(("rail-guild", guild.id.as_str())),
                Sense::click_and_drag(),
            );
            let is_current = current.as_deref() == Some(guild.id.as_str());
            painter.rect_filled(
                tile,
                CornerRadius::same(16),
                Color32::from_rgb(38, 40, 50),
            );
            if let Some(texture) = &textures[index] {
                egui::Image::new((texture.id(), tile.size()))
                    .corner_radius(CornerRadius::same(16))
                    .fit_to_exact_size(tile.size())
                    .paint_at(ui, tile);
            } else {
                painter.text(
                    tile.center(),
                    Align2::CENTER_CENTER,
                    guild.name.chars().next().unwrap_or('房').to_string(),
                    FontId::proportional(20.0),
                    Color32::from_rgba_unmultiplied(235, 236, 245, 200),
                );
            }
            let hovered = response.hovered();
            painter.rect_stroke(
                tile,
                CornerRadius::same(16),
                Stroke::new(
                    if is_current { 2.0 } else { 1.0 },
                    if is_current {
                        theme::ACCENT
                    } else if hovered {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 60)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 18)
                    },
                ),
                egui::StrokeKind::Inside,
            );
            if guild.locked {
                painter.circle_filled(
                    Pos2::new(tile.right() - 9.0, tile.top() + 9.0),
                    5.0,
                    Color32::from_rgb(24, 25, 32),
                );
                painter.text(
                    Pos2::new(tile.right() - 9.0, tile.top() + 9.0),
                    Align2::CENTER_CENTER,
                    "锁",
                    FontId::proportional(6.5),
                    theme::TEXT_DIM,
                );
            }
            if guild.member_count > 0 {
                painter.text(
                    Pos2::new(tile.left() + 5.0, tile.bottom() - 4.0),
                    Align2::LEFT_BOTTOM,
                    guild.member_count.to_string(),
                    FontId::proportional(9.5),
                    Color32::WHITE,
                );
            }
            if response.clicked() {
                clicked = Some(guild.id.clone());
            }
            if response.secondary_clicked() {
                right_clicked = Some((
                    guild.id.clone(),
                    ui.input(|input| input.pointer.interact_pos())
                        .unwrap_or_else(|| tile.center()),
                ));
            }
            if response.hovered() && ui.input(|input| input.pointer.primary_pressed()) {
                self.guild_press = Some((guild.id.clone(), Instant::now()));
            }
            let pressed_here = self
                .guild_press
                .as_ref()
                .map(|(id, _)| id == &guild.id)
                .unwrap_or(false);
            if pressed_here && response.is_pointer_button_down_on() {
                if let Some((_, started)) = &self.guild_press {
                    if started.elapsed().as_millis() > 320 {
                        self.dragging_guild = Some(guild.id.clone());
                    }
                }
            }
            tiles.push((guild.id.clone(), tile));
        }

        // 拖动中的浮动卡片
        if drag_active {
            if let Some(drag_id) = self.dragging_guild.clone() {
                if let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) {
                    if let Some(index) = guilds.iter().position(|g| g.id == drag_id) {
                        let tile = Rect::from_center_size(pointer, Vec2::splat(58.0));
                        painter.rect_filled(
                            tile,
                            CornerRadius::same(16),
                            Color32::from_rgba_unmultiplied(30, 32, 40, 230),
                        );
                        if let Some(texture) = &textures[index] {
                            egui::Image::new((texture.id(), tile.size()))
                                .corner_radius(CornerRadius::same(16))
                                .fit_to_exact_size(tile.size())
                                .paint_at(ui, tile);
                        }
                        painter.rect_stroke(
                            tile,
                            CornerRadius::same(16),
                            Stroke::new(2.0, theme::ACCENT),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }
        }

        if ui.input(|input| input.pointer.any_released()) {
            if let Some(drag_id) = self.dragging_guild.clone() {
                let pointer_y = ui
                    .input(|input| input.pointer.interact_pos())
                    .map(|pos| pos.y)
                    .unwrap_or(f32::MAX);
                let mut order: Vec<String> = guilds.iter().map(|g| g.id.clone()).collect();
                if let Some(from) = order.iter().position(|id| id == &drag_id) {
                    order.remove(from);
                    let mut target = tiles
                        .iter()
                        .position(|(_, tile)| pointer_y < tile.center().y)
                        .unwrap_or(order.len());
                    if target > order.len() {
                        target = order.len();
                    }
                    order.insert(target, drag_id.clone());
                    self.session.my_guilds.sort_by_key(|guild| {
                        order
                            .iter()
                            .position(|id| id == &guild.id)
                            .unwrap_or(usize::MAX)
                    });
                    self.settings.guild_order =
                        self.session.my_guilds.iter().map(|g| g.id.clone()).collect();
                    self.save_settings();
                }
                self.dragging_guild = None;
            }
            self.guild_press = None;
        }

        // 新建房间
        let add_rect = Rect::from_center_size(
            Pos2::new(rect.center().x, list_top + guilds.len() as f32 * 68.0 + 34.0),
            Vec2::splat(46.0),
        );
        if add_rect.bottom() < list_limit + 10.0 {
            let response = ui.interact(add_rect, Id::new("rail-add"), Sense::click());
            painter.rect_filled(
                add_rect,
                CornerRadius::same(14),
                if response.hovered() {
                    Color32::from_rgb(52, 54, 68)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 12)
                },
            );
            painter.line_segment(
                [
                    Pos2::new(add_rect.center().x - 8.0, add_rect.center().y),
                    Pos2::new(add_rect.center().x + 8.0, add_rect.center().y),
                ],
                Stroke::new(1.6, theme::TEXT_DIM),
            );
            painter.line_segment(
                [
                    Pos2::new(add_rect.center().x, add_rect.center().y - 8.0),
                    Pos2::new(add_rect.center().x, add_rect.center().y + 8.0),
                ],
                Stroke::new(1.6, theme::TEXT_DIM),
            );
            if response.clicked() {
                self.open_create_room();
            }
        }

        // 左下角设置入口
        let settings_rect = Rect::from_center_size(
            Pos2::new(rect.center().x, rect.bottom() - 30.0),
            Vec2::splat(40.0),
        );
        let settings_response =
            ui.interact(settings_rect, Id::new("rail-settings"), Sense::click());
        if settings_response.hovered() {
            painter.rect_filled(
                settings_rect,
                CornerRadius::same(11),
                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
            );
        }
        draw_gear(&painter, settings_rect.center(), theme::TEXT_DIM);
        if settings_response.clicked() {
            self.settings_open = true;
            self.settings_tab = crate::app::SettingsTab::Account;
        }

        if let Some(id) = clicked {
            self.join_guild(&id);
        }
        if let Some((id, pos)) = right_clicked {
            self.room_menu_open = true;
            self.room_menu_pos = pos;
            self.guild_menu_target = Some(id);
        }
    }

    // ---------------- 侧栏：房间信息 + 频道 ----------------

    fn draw_sidebar(&mut self, ui: &mut Ui, _ctx: &egui::Context) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(
            rect,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(18, 19, 25, 210),
        );

        let room_name = if self.session.current_guild_name.is_empty() {
            "未进入房间".to_string()
        } else {
            self.session.current_guild_name.clone()
        };
        // 房间标题区：不再显示头图，整体上移，压缩为紧凑的两行
        painter.text(
            Pos2::new(rect.left() + 20.0, rect.top() + 26.0),
            Align2::LEFT_CENTER,
            &room_name,
            FontId::proportional(16.0),
            theme::TEXT,
        );

        // 房间号复制
        let code = self.session.current_guild_code.clone();
        if !code.is_empty() {
            let chip = Rect::from_min_size(
                Pos2::new(rect.left() + 18.0, rect.top() + 44.0),
                Vec2::new(96.0, 18.0),
            );
            painter.rect_filled(
                chip,
                CornerRadius::same(9),
                Color32::from_rgba_unmultiplied(255, 255, 255, 16),
            );
            painter.text(
                chip.center(),
                Align2::CENTER_CENTER,
                format!("房间号 {code}"),
                FontId::proportional(9.5),
                theme::TEXT,
            );
            let chip_response = ui.interact(chip, Id::new("room-code-chip"), Sense::click());
            if chip_response.clicked() {
                crate::platform::set_clipboard(&code);
                self.toast("已复制房间号");
            }
            if chip_response.hovered() {
                painter.rect_stroke(
                    chip,
                    CornerRadius::same(9),
                    Stroke::new(1.0, theme::ACCENT),
                    egui::StrokeKind::Inside,
                );
            }
        }

        // 房间菜单按钮
        let menu_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 20.0, rect.top() + 26.0),
            Vec2::splat(28.0),
        );
        let menu_response = ui.interact(menu_rect, Id::new("room-menu-btn"), Sense::click());
        if menu_response.hovered() {
            painter.rect_filled(
                menu_rect,
                CornerRadius::same(9),
                Color32::from_rgba_unmultiplied(0, 0, 0, 110),
            );
        }
        for offset in [-5.0f32, 0.0, 5.0] {
            painter.circle_filled(
                Pos2::new(menu_rect.center().x, menu_rect.center().y + offset),
                1.6,
                Color32::WHITE,
            );
        }
        if menu_response.clicked() {
            self.guild_menu_open = true;
            self.guild_menu_pos = ui
                .input(|input| input.pointer.interact_pos())
                .unwrap_or_else(|| menu_rect.left_bottom());
        }

        // 频道列表
        let channels = self.session.channels.clone();
        let title_y = rect.top() + 84.0;
        painter.text(
            Pos2::new(rect.left() + 20.0, title_y),
            Align2::LEFT_CENTER,
            format!("语音频道 · {}/{}", channels.len(), MAX_CHANNELS),
            FontId::proportional(11.5),
            theme::TEXT_DIM,
        );
        let mut y = title_y + 18.0;
        let list_bottom = rect.bottom() - 84.0;
        for channel in &channels {
            if y + 42.0 > list_bottom {
                break;
            }
            let row = Rect::from_min_size(
                Pos2::new(rect.left() + 12.0, y),
                Vec2::new(rect.width() - 24.0, 40.0),
            );
            let response = ui.interact(
                row,
                Id::new(("channel-row", channel.id.as_str())),
                Sense::click(),
            );
            if channel.is_joined {
                painter.rect_filled(row, CornerRadius::same(11), theme::ACCENT_SOFT);
                painter.rect_stroke(
                    row,
                    CornerRadius::same(11),
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(124, 92, 255, 120)),
                    egui::StrokeKind::Inside,
                );
            } else if response.hovered() {
                painter.rect_filled(
                    row,
                    CornerRadius::same(11),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 12),
                );
            }
            draw_speaker(
                &painter,
                Pos2::new(row.left() + 18.0, row.center().y),
                if channel.is_joined {
                    theme::ACCENT
                } else {
                    theme::TEXT_DIM
                },
            );
            painter.text(
                Pos2::new(row.left() + 36.0, row.center().y),
                Align2::LEFT_CENTER,
                &channel.name,
                FontId::proportional(13.0),
                if channel.is_joined {
                    Color32::WHITE
                } else {
                    theme::TEXT
                },
            );
            if channel.member_count > 0 {
                painter.text(
                    Pos2::new(row.right() - 14.0, row.center().y),
                    Align2::RIGHT_CENTER,
                    channel.member_count.to_string(),
                    FontId::proportional(11.0),
                    if channel.is_joined {
                        Color32::WHITE
                    } else {
                        theme::TEXT_DIM
                    },
                );
            }
            if response.clicked() {
                self.join_channel(&channel.id);
            }
            y += 46.0;
        }

        // 新建频道
        if self.session.is_guild_owner() && y + 34.0 <= list_bottom {
            let row = Rect::from_min_size(
                Pos2::new(rect.left() + 12.0, y),
                Vec2::new(rect.width() - 24.0, 32.0),
            );
            let enabled = self.session.can_create_channel();
            let response = ui.interact(row, Id::new("add-channel"), Sense::click());
            let color = if enabled {
                if response.hovered() {
                    theme::TEXT
                } else {
                    theme::TEXT_DIM
                }
            } else {
                Color32::from_rgb(88, 91, 104)
            };
            painter.text(
                Pos2::new(row.left() + 18.0, row.center().y),
                Align2::LEFT_CENTER,
                if enabled {
                    "＋ 新建频道"
                } else {
                    "频道已达上限"
                },
                FontId::proportional(12.5),
                color,
            );
            if enabled && response.clicked() {
                self.channel_dialog = Some(String::new());
            }
        }

        // 底部状态卡片
        let card = Rect::from_min_max(
            Pos2::new(rect.left() + 12.0, rect.bottom() - 74.0),
            Pos2::new(rect.right() - 12.0, rect.bottom() - 12.0),
        );
        painter.rect_filled(
            card,
            CornerRadius::same(13),
            Color32::from_rgba_unmultiplied(30, 32, 40, 210),
        );
        let state_text = if self.session.is_muted {
            "麦克风已静音"
        } else if self.session.is_in_channel {
            "语音已连接"
        } else {
            "未加入频道"
        };
        painter.text(
            Pos2::new(card.left() + 14.0, card.center().y - 10.0),
            Align2::LEFT_CENTER,
            if self.session.my_name.is_empty() {
                "未登录"
            } else {
                &self.session.my_name
            },
            FontId::proportional(13.0),
            theme::TEXT,
        );
        painter.text(
            Pos2::new(card.left() + 14.0, card.center().y + 10.0),
            Align2::LEFT_CENTER,
            state_text,
            FontId::proportional(10.5),
            if self.session.is_muted {
                theme::DANGER
            } else {
                theme::TEXT_DIM
            },
        );
    }

    // ---------------- 主区域 ----------------

    fn draw_stage(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let rect = ui.max_rect();
        // 不再绘制顶部频道横幅：频道名与在线人数已由左侧频道列表显示
        let body = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.bottom() - 44.0));
        if self.session.is_in_channel {
            self.draw_member_grid(ui, ctx, body);
        } else {
            self.draw_welcome(ui, ctx, body);
        }

        self.draw_control_bar(ui, rect);
    }

    fn draw_welcome(&mut self, ui: &mut Ui, _ctx: &egui::Context, body: Rect) {
        let painter = ui.painter().clone();
        let channels = self.session.channels.clone();
        if self.session.current_guild_id.is_none() {
            let center = body.center();
            painter.text(
                Pos2::new(center.x, center.y - 12.0),
                Align2::CENTER_CENTER,
                "还没有加入任何房间",
                FontId::proportional(17.0),
                theme::TEXT,
            );
            painter.text(
                Pos2::new(center.x, center.y + 16.0),
                Align2::CENTER_CENTER,
                "点击左侧 + 创建语音房间，或在标题栏输入 6 位房间号加入",
                FontId::proportional(12.0),
                theme::TEXT_DIM,
            );
            return;
        }
        painter.text(
            Pos2::new(body.left() + 28.0, body.top() + 30.0),
            Align2::LEFT_CENTER,
            format!("语音频道 · {}/{}", channels.len(), MAX_CHANNELS),
            FontId::proportional(16.0),
            theme::TEXT,
        );
        painter.text(
            Pos2::new(body.left() + 28.0, body.top() + 52.0),
            Align2::LEFT_CENTER,
            "点击频道加入语音",
            FontId::proportional(11.0),
            theme::TEXT_DIM,
        );

        if channels.is_empty() {
            let center = body.center();
            painter.text(
                Pos2::new(center.x, center.y - 18.0),
                Align2::CENTER_CENTER,
                "房间还没有语音频道",
                FontId::proportional(17.0),
                theme::TEXT,
            );
            if self.session.is_guild_owner() {
                painter.text(
                    Pos2::new(center.x, center.y + 10.0),
                    Align2::CENTER_CENTER,
                    "创建第一个频道，邀请好友开始语音",
                    FontId::proportional(11.5),
                    theme::TEXT_DIM,
                );
                let button = Rect::from_center_size(
                    Pos2::new(center.x, center.y + 56.0),
                    Vec2::new(140.0, 38.0),
                );
                let response =
                    ui.interact(button, Id::new("empty-create-channel"), Sense::click());
                painter.rect_filled(
                    button,
                    CornerRadius::same(10),
                    if response.hovered() {
                        Color32::from_rgb(138, 108, 255)
                    } else {
                        theme::ACCENT
                    },
                );
                painter.text(
                    button.center(),
                    Align2::CENTER_CENTER,
                    "新建频道",
                    FontId::proportional(13.5),
                    Color32::WHITE,
                );
                if response.clicked() {
                    self.channel_dialog = Some(String::new());
                }
            } else {
                painter.text(
                    Pos2::new(center.x, center.y + 10.0),
                    Align2::CENTER_CENTER,
                    "等待房主创建频道",
                    FontId::proportional(11.5),
                    theme::TEXT_DIM,
                );
            }
            return;
        }

        let grid = Rect::from_min_size(
            Pos2::new(body.left() + 28.0, body.top() + 76.0),
            Vec2::new(body.width() - 56.0, body.height() - 92.0),
        );
        let card_width = 210.0;
        let card_height = 96.0;
        let gap = 14.0;
        let columns =
            (((grid.width() + gap) / (card_width + gap)).floor() as usize).max(1);
        let mut index = 0usize;
        for channel in &channels {
            let column = index % columns;
            let row = index / columns;
            let pos = Pos2::new(
                grid.left() + column as f32 * (card_width + gap),
                grid.top() + row as f32 * (card_height + gap),
            );
            if pos.y + card_height > grid.bottom() {
                break;
            }
            let card = Rect::from_min_size(pos, Vec2::new(card_width, card_height));
            let response = ui.interact(
                card,
                Id::new(("stage-channel", channel.id.as_str())),
                Sense::click(),
            );
            painter.rect_filled(
                card,
                CornerRadius::same(14),
                if channel.is_joined {
                    theme::ACCENT_SOFT
                } else if response.hovered() {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 18)
                } else {
                    Color32::from_rgba_unmultiplied(30, 32, 40, 210)
                },
            );
            painter.rect_stroke(
                card,
                CornerRadius::same(14),
                Stroke::new(
                    1.0,
                    if channel.is_joined {
                        Color32::from_rgba_unmultiplied(124, 92, 255, 140)
                    } else {
                        Color32::from_rgb(45, 47, 58)
                    },
                ),
                egui::StrokeKind::Inside,
            );
            draw_speaker(
                &painter,
                Pos2::new(card.left() + 26.0, card.top() + 32.0),
                if channel.is_joined {
                    theme::ACCENT
                } else {
                    theme::TEXT_DIM
                },
            );
            painter.text(
                Pos2::new(card.left() + 46.0, card.top() + 32.0),
                Align2::LEFT_CENTER,
                &channel.name,
                FontId::proportional(14.0),
                theme::TEXT,
            );
            painter.text(
                Pos2::new(card.left() + 26.0, card.top() + 64.0),
                Align2::LEFT_CENTER,
                format!("{} 人在线", channel.member_count),
                FontId::proportional(11.0),
                theme::TEXT_DIM,
            );
            if channel.is_joined {
                painter.text(
                    Pos2::new(card.right() - 16.0, card.top() + 20.0),
                    Align2::RIGHT_CENTER,
                    "已连接",
                    FontId::proportional(10.0),
                    theme::ACCENT,
                );
            }
            if response.clicked() {
                self.join_channel(&channel.id);
            }
            index += 1;
        }
        if self.session.is_guild_owner() && channels.len() < MAX_CHANNELS {
            let column = index % columns;
            let row = index / columns;
            let pos = Pos2::new(
                grid.left() + column as f32 * (card_width + gap),
                grid.top() + row as f32 * (card_height + gap),
            );
            if pos.y + card_height <= grid.bottom() {
                let card = Rect::from_min_size(pos, Vec2::new(card_width, card_height));
                let response =
                    ui.interact(card, Id::new("stage-add-channel"), Sense::click());
                painter.rect_filled(
                    card,
                    CornerRadius::same(14),
                    if response.hovered() {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 22)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                    },
                );
                painter.text(
                    card.center(),
                    Align2::CENTER_CENTER,
                    "＋ 新建频道",
                    FontId::proportional(13.0),
                    theme::TEXT_DIM,
                );
                if response.clicked() {
                    self.channel_dialog = Some(String::new());
                }
            }
        }
    }

    fn draw_member_grid(&mut self, ui: &mut Ui, ctx: &egui::Context, body: Rect) {
        struct Card {
            id: String,
            name: String,
            avatar: String,
            avatar_version: u64,
            speaking: bool,
            muted: bool,
            locally_muted: bool,
            line: String,
            detail: String,
            is_self: bool,
        }
        let mut cards: Vec<Card> = Vec::new();
        cards.push(Card {
            id: self.session.my_id.clone(),
            name: if self.session.my_name.is_empty() {
                "我".to_string()
            } else {
                format!("{}（我）", self.session.my_name)
            },
            avatar: self.session.my_avatar.clone(),
            avatar_version: self.session.avatar_version,
            speaking: self.session.local_level > 0.03 && !self.session.is_muted,
            muted: self.session.is_muted,
            locally_muted: false,
            line: if self.session.is_muted {
                "已静音".to_string()
            } else {
                "语音已连接".to_string()
            },
            detail: "本机".to_string(),
            is_self: true,
        });
        for member in &self.session.members {
            let muted = member.muted || member.locally_muted;
            let line = if member.locally_muted {
                "已单独静音".to_string()
            } else if member.muted {
                "已静音".to_string()
            } else {
                format!(
                    "{} · 接收 {:.0} kbps",
                    if member.connection_mode.is_empty() {
                        "连接中"
                    } else {
                        &member.connection_mode
                    },
                    member.recv_kbps
                )
            };
            // 服务端说话状态或本地播放电平任一为真即点亮描边
            let playing = self
                .peer_speaking
                .get(&member.id)
                .copied()
                .unwrap_or(false);
            cards.push(Card {
                id: member.id.clone(),
                name: member.name.clone(),
                avatar: member.avatar.clone(),
                avatar_version: member.avatar_version,
                speaking: (member.speaking || playing) && !muted,
                muted,
                locally_muted: member.locally_muted,
                line,
                detail: String::new(),
                is_self: false,
            });
        }
        let textures: Vec<_> = cards
            .iter()
            .map(|card| self.avatar_texture_at(ctx, &card.id, &card.avatar, card.avatar_version))
            .collect();

        let painter = ui.painter().clone();
        let grid = body.shrink2(Vec2::new(22.0, 16.0));
        let cols = (((grid.width() + 14.0) / 236.0).floor() as usize).max(1);
        let mut menu: Option<(String, Pos2)> = None;
        let mut pending_volumes: Vec<(String, f32)> = Vec::new();
        let mut save_volume = false;
        for (index, card) in cards.iter().enumerate() {
            let col = index % cols;
            let row = index / cols;
            let pos = Pos2::new(
                grid.left() + col as f32 * 236.0,
                grid.top() + row as f32 * 162.0,
            );
            if pos.y + 150.0 > grid.bottom() {
                break;
            }
            let card_rect = Rect::from_min_size(pos, Vec2::new(222.0, 150.0));
            let response = ui.interact(
                card_rect,
                Id::new(("member-card", card.id.as_str())),
                Sense::click(),
            );
            painter.rect_filled(
                card_rect,
                CornerRadius::same(15),
                if response.hovered() {
                    Color32::from_rgba_unmultiplied(38, 40, 50, 235)
                } else {
                    Color32::from_rgba_unmultiplied(30, 32, 40, 220)
                },
            );
            painter.rect_stroke(
                card_rect,
                CornerRadius::same(15),
                Stroke::new(
                    if card.speaking { 1.6 } else { 1.0 },
                    if card.speaking {
                        theme::SPEAKING
                    } else {
                        Color32::from_rgb(45, 47, 58)
                    },
                ),
                egui::StrokeKind::Inside,
            );
            let avatar_rect = Rect::from_min_size(
                Pos2::new(card_rect.left() + 16.0, card_rect.top() + 22.0),
                Vec2::splat(58.0),
            );
            crate::ui_misc::draw_avatar_rect(
                ui,
                avatar_rect,
                textures[index].as_ref(),
                &card.name,
                29,
                card.speaking,
                card.muted,
            );
            painter.text(
                Pos2::new(avatar_rect.right() + 12.0, card_rect.top() + 34.0),
                Align2::LEFT_CENTER,
                &card.name,
                FontId::proportional(14.5),
                if card.speaking {
                    Color32::WHITE
                } else {
                    theme::TEXT
                },
            );
            painter.text(
                Pos2::new(avatar_rect.right() + 12.0, card_rect.top() + 56.0),
                Align2::LEFT_CENTER,
                &card.line,
                FontId::proportional(10.5),
                if card.muted {
                    Color32::DARK_GRAY
                } else {
                    theme::TEXT_DIM
                },
            );
            if card.speaking {
                painter.circle_filled(
                    Pos2::new(card_rect.right() - 16.0, card_rect.top() + 16.0),
                    4.0,
                    theme::SPEAKING,
                );
            }
            // 卡片右下角：单独静音该成员的小麦克风按钮
            if !card.is_self {
                let mic_rect = Rect::from_center_size(
                    Pos2::new(card_rect.right() - 21.0, card_rect.bottom() - 21.0),
                    Vec2::splat(26.0),
                );
                let mic_response = ui.interact(
                    mic_rect,
                    Id::new(("member-mic", card.id.as_str())),
                    Sense::click(),
                );
                if card.locally_muted {
                    painter.rect_filled(
                        mic_rect,
                        CornerRadius::same(9),
                        Color32::from_rgba_unmultiplied(235, 92, 112, 52),
                    );
                    painter.rect_stroke(
                        mic_rect,
                        CornerRadius::same(9),
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(235, 92, 112, 150)),
                        egui::StrokeKind::Inside,
                    );
                } else if mic_response.hovered() {
                    painter.rect_filled(
                        mic_rect,
                        CornerRadius::same(9),
                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                    );
                }
                crate::ui_misc::mic_icon(
                    ui,
                    mic_rect,
                    card.locally_muted,
                    if card.locally_muted {
                        theme::DANGER
                    } else {
                        theme::TEXT_DIM
                    },
                );
                let mic_response = mic_response.on_hover_text(if card.locally_muted {
                    "取消单独静音"
                } else {
                    "单独静音该成员"
                });
                if mic_response.clicked() {
                    self.toggle_member_mute(&card.id);
                }
                // 卡片底部：该成员的单独音量滑条（持久化，重启/重新进频道仍生效）
                let volume = self
                    .settings
                    .member_volumes
                    .get(&card.id)
                    .copied()
                    .unwrap_or(1.0);
                let mut next_volume = volume;
                let slider_rect = Rect::from_min_max(
                    Pos2::new(card_rect.left() + 16.0, card_rect.bottom() - 34.0),
                    Pos2::new(card_rect.right() - 52.0, card_rect.bottom() - 14.0),
                );
                painter.text(
                    Pos2::new(card_rect.left() + 16.0, card_rect.bottom() - 42.0),
                    Align2::LEFT_CENTER,
                    format!("音量 {:.0}%", volume * 100.0),
                    FontId::proportional(9.5),
                    theme::TEXT_DIM,
                );
                let slider_response = ui.put(
                    slider_rect,
                    egui::Slider::new(&mut next_volume, 0.0..=2.0).show_value(false),
                );
                if slider_response.changed() {
                    pending_volumes.push((card.id.clone(), next_volume));
                }
                if slider_response.drag_stopped() || slider_response.lost_focus() {
                    save_volume = true;
                }
            }
            if !card.is_self && response.secondary_clicked() {
                menu = Some((
                    card.id.clone(),
                    ui.input(|input| input.pointer.interact_pos())
                        .unwrap_or_else(|| card_rect.center()),
                ));
            }
        }
        for (id, volume) in pending_volumes {
            let volume = volume.clamp(0.0, 2.0);
            self.settings.member_volumes.insert(id.clone(), volume);
            if let Some(media) = &self.media {
                media.set_peer_gain(id, volume);
            }
        }
        if save_volume {
            self.save_settings();
        }
        if let Some(value) = menu {
            self.member_menu = Some(value);
        }
    }

    fn draw_control_bar(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().clone();
        let bar = Rect::from_min_size(
            Pos2::new(rect.left(), rect.bottom() - 44.0),
            Vec2::new(rect.width(), 44.0),
        );
        painter.rect_filled(
            bar,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(15, 16, 21, 190),
        );
        painter.line_segment(
            [bar.left_top(), bar.right_top()],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 12)),
        );
        let text = if let Some(stats) = &self.stats {
            let mut parts = vec![
                format!("↑ {:.0} kbps", stats.uplink_kbps),
                format!("↓ {:.0} kbps", stats.downlink_kbps),
                format!("RTT {:.0} ms", stats.rtt_ms),
                format!("丢包 {:.1}%", stats.loss),
                format!("抖动 {:.0} ms", stats.jitter_ms),
            ];
            if stats.turn_active {
                parts.push(format!("TURN/{}", stats.turn_proto.to_uppercase()));
            }
            parts.join("   ")
        } else if !self.media_info.is_empty() {
            self.media_info.clone()
        } else {
            self.connection_text().to_string()
        };
        painter.text(
            Pos2::new(bar.left() + 24.0, bar.center().y),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(10.5),
            theme::TEXT_DIM,
        );
        let right = if self.session.is_muted {
            Some(("麦克风已静音", theme::DANGER))
        } else if self.session.is_receive_muted {
            Some(("已停止接收语音", theme::DANGER))
        } else if self.session.is_in_channel {
            Some(("语音已连接", theme::TEXT_DIM))
        } else {
            None
        };
        // 右下角：音量均衡开关
        let equalize_on = self.settings.volume_equalize;
        let pill = Rect::from_min_size(
            Pos2::new(bar.right() - 132.0, bar.center().y - 13.0),
            Vec2::new(108.0, 26.0),
        );
        let pill_response = ui.interact(pill, Id::new("volume-equalize"), Sense::click());
        painter.rect_filled(
            pill,
            CornerRadius::same(13),
            if equalize_on {
                theme::ACCENT_SOFT
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 10)
            },
        );
        painter.rect_stroke(
            pill,
            CornerRadius::same(13),
            Stroke::new(
                1.0,
                if equalize_on {
                    Color32::from_rgba_unmultiplied(111, 140, 255, 160)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 22)
                },
            ),
            egui::StrokeKind::Inside,
        );
        let knob_x = if equalize_on {
            pill.right() - 15.0
        } else {
            pill.left() + 15.0
        };
        painter.circle_filled(
            Pos2::new(knob_x, pill.center().y),
            5.0,
            if equalize_on {
                Color32::WHITE
            } else {
                theme::TEXT_DIM
            },
        );
        painter.text(
            Pos2::new(pill.center().x + 2.0, pill.center().y),
            Align2::CENTER_CENTER,
            "音量均衡",
            FontId::proportional(10.5),
            if equalize_on {
                Color32::WHITE
            } else {
                theme::TEXT_DIM
            },
        );
        let pill_response = pill_response.on_hover_text(if equalize_on {
            "已开启：自动把各成员音量拉到接近一致，点击关闭"
        } else {
            "开启后自动把各成员音量拉到接近一致"
        });
        if pill_response.clicked() {
            let next = !equalize_on;
            self.settings.volume_equalize = next;
            if let Some(media) = &self.media {
                media.set_equalize(next);
            }
            self.save_settings();
            self.toast(if next {
                "音量均衡已开启"
            } else {
                "音量均衡已关闭"
            });
        }
        if let Some((label, color)) = right {
            painter.text(
                Pos2::new(pill.left() - 16.0, bar.center().y),
                Align2::RIGHT_CENTER,
                label,
                FontId::proportional(10.5),
                color,
            );
        }
    }

    // ---------------- 弹出菜单 ----------------

    fn draw_menus(&mut self, ctx: &egui::Context) {
        if self.own_menu_open {
            let items: [(&str, bool); 1] = [("个人资料", false)];
            if let Some(index) = crate::ui_misc::context_menu(
                ctx,
                Id::new("own-menu"),
                self.own_menu_pos,
                &items,
            ) {
                self.own_menu_open = false;
                if index == 0 {
                    self.settings_open = true;
                    self.settings_tab = crate::app::SettingsTab::Account;
                }
            }
        }

        if self.guild_menu_open {
            let owner = self.session.is_guild_owner();
            let locked = self.session.is_guild_locked;
            let mut items: Vec<(&str, bool)> = vec![("复制房间号", false)];
            if owner {
                items.push(("新建频道", false));
                items.push(("修改头图", false));
                items.push(if locked {
                    ("修改进入密码", false)
                } else {
                    ("设置进入密码", false)
                });
                items.push(("解散房间", true));
            } else {
                items.push(("离开房间", false));
                items.push(("从列表移除", true));
            }
            if let Some(index) = crate::ui_misc::context_menu(
                ctx,
                Id::new("guild-menu"),
                self.guild_menu_pos,
                &items,
            ) {
                self.guild_menu_open = false;
                match (owner, index) {
                    (_, 0) => {
                        let code = self.session.current_guild_code.clone();
                        if !code.is_empty() {
                            crate::platform::set_clipboard(&code);
                            self.toast("已复制房间号");
                        }
                    }
                    (true, 1) => self.channel_dialog = Some(String::new()),
                    (true, 2) => self.upload_header_dialog(),
                    (true, 3) => {
                        self.room_password_dialog =
                            Some((locked, String::new()));
                    }
                    (true, 4) => {
                        self.confirm = Some(crate::app::ConfirmDialog {
                            title: "解散房间".to_string(),
                            message: "解散后所有成员会立即退出，且无法恢复。确定解散吗？"
                                .to_string(),
                            kind: crate::app::ConfirmKind::DissolveGuild,
                        });
                    }
                    (false, 1) => self.leave_guild(),
                    (false, 2) => {
                        if let Some(id) = self.session.current_guild_id.clone() {
                            self.remove_guild(&id);
                        }
                    }
                    _ => {}
                }
            }
        }

        if self.room_menu_open {
            if let Some(target) = self.guild_menu_target.clone() {
                let is_current = self.session.current_guild_id.as_deref() == Some(target.as_str());
                let mut items: Vec<(&str, bool)> = vec![("复制房间号", false)];
                if is_current {
                    items.push(("离开房间", false));
                }
                items.push(("从列表移除", true));
                if let Some(index) = crate::ui_misc::context_menu(
                    ctx,
                    Id::new("room-list-menu"),
                    self.room_menu_pos,
                    &items,
                ) {
                    self.room_menu_open = false;
                    match (is_current, index) {
                        (_, 0) => {
                            if let Some(guild) =
                                self.session.my_guilds.iter().find(|g| g.id == target)
                            {
                                if !guild.code.is_empty() {
                                    let code = guild.code.clone();
                                    crate::platform::set_clipboard(&code);
                                    self.toast("已复制房间号");
                                }
                            }
                        }
                        (true, 1) => self.leave_guild(),
                        (true, 2) => self.remove_guild(&target),
                        (false, 1) => self.remove_guild(&target),
                        _ => {}
                    }
                }
            }
        }

        if let Some((member_id, pos)) = self.member_menu.clone() {
            let info = self
                .session
                .members
                .iter()
                .find(|member| member.id == member_id)
                .cloned();
            if let Some(member) = info {
                let mut items: Vec<(&str, bool)> = Vec::new();
                if member.can_kick {
                    items.push(("移出房间", true));
                }
                if items.is_empty() {
                    self.member_menu = None;
                } else if let Some(index) = crate::ui_misc::context_menu(
                    ctx,
                    Id::new("member-menu"),
                    pos,
                    &items,
                ) {
                    self.member_menu = None;
                    if index == 0 {
                        self.confirm = Some(crate::app::ConfirmDialog {
                            title: "移出成员".to_string(),
                            message: format!("确定把 {} 移出房间吗？", member.name),
                            kind: crate::app::ConfirmKind::Kick(member_id.clone()),
                        });
                    }
                }
            } else {
                self.member_menu = None;
            }
        }
    }

    // ---------------- 动作 ----------------

    pub fn open_create_room(&mut self) {
        self.create_room = Some(crate::app::CreateRoomForm {
            name: format!("{}的语音房", self.session.account_name),
            header: "aurora".to_string(),
            custom_path: None,
            password: String::new(),
        });
    }

    pub fn create_guild(
        &mut self,
        name: &str,
        header: &str,
        password: &str,
        custom_path: Option<String>,
    ) {
        if self.send_error_if_offline() {
            return;
        }
        self.send(serde_json::json!({
            "type": "guild.create",
            "name": name,
            "header": header,
        }));
        if !password.trim().is_empty() {
            self.send(serde_json::json!({
                "type": "guild.setPassword",
                "password": password.trim(),
            }));
        }
        self.pending_custom_header = custom_path;
        self.session.status = "正在创建房间…".to_string();
    }

    pub fn add_channel(&mut self, name: &str) {
        if self.send_error_if_offline() {
            return;
        }
        self.send(serde_json::json!({
            "type": "guild.addChannel",
            "name": name,
        }));
    }

    pub fn set_room_password(&mut self, password: &str) {
        if self.send_error_if_offline() {
            return;
        }
        self.send(serde_json::json!({
            "type": "guild.setPassword",
            "password": password,
        }));
        self.toast(if password.is_empty() {
            "已取消进入密码"
        } else {
            "已设置进入密码"
        });
    }

    pub fn kick_member(&mut self, member_id: &str) {
        if self.send_error_if_offline() {
            return;
        }
        self.send(serde_json::json!({
            "type": "guild.kick",
            "targetId": member_id,
        }));
    }

    pub fn dissolve_guild(&mut self) {
        if self.send_error_if_offline() {
            return;
        }
        self.send(serde_json::json!({"type": "guild.dissolve"}));
    }

    pub fn remove_guild(&mut self, guild_id: &str) {
        if self.send_error_if_offline() {
            return;
        }
        self.send(serde_json::json!({
            "type": "guild.remove",
            "guildId": guild_id,
        }));
    }
}

pub(crate) fn draw_gear(painter: &egui::Painter, center: Pos2, color: Color32) {
    painter.circle_stroke(center, 7.0, Stroke::new(1.5, color));
    painter.circle_filled(center, 2.4, color);
    for index in 0..8 {
        let angle = index as f32 * std::f32::consts::TAU / 8.0;
        let inner = Pos2::new(center.x + angle.cos() * 8.5, center.y + angle.sin() * 8.5);
        let outer = Pos2::new(center.x + angle.cos() * 11.5, center.y + angle.sin() * 11.5);
        painter.line_segment([inner, outer], Stroke::new(1.4, color));
    }
}

fn draw_speaker(painter: &egui::Painter, center: Pos2, color: Color32) {
    let body = Rect::from_center_size(
        Pos2::new(center.x - 2.5, center.y),
        Vec2::new(6.0, 8.0),
    );
    painter.rect_filled(body, CornerRadius::same(1), color);
    painter.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(center.x + 0.5, center.y - 4.0),
            Pos2::new(center.x + 5.5, center.y - 7.0),
            Pos2::new(center.x + 5.5, center.y + 7.0),
            Pos2::new(center.x + 0.5, center.y + 4.0),
        ],
        color,
        Stroke::NONE,
    ));
    if true {
        painter.circle_stroke(
            Pos2::new(center.x + 6.0, center.y),
            4.0,
            Stroke::new(1.0, color),
        );
    }
}
